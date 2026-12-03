//! `oxide`: run an interactive OxiUI page on the bare Linux console (Stage 7.2b).
//!
//! ```text
//! oxide run <page.thtml> --device /dev/fb0 --really-write-device      (feature `device`; needs OXIDE_ALLOW_DEVICE=1)
//!       [--scale S] [--keymap us|pl] [--tty /dev/ttyN] [--no-cursor] [--stats]
//!       [--script FILE [--realtime] [--hold-secs N]] [--no-vt] [--no-grab] [--max-secs N]
//! oxide run <page.thtml> --headless WxH [--script FILE] [--png OUT.png]   (no device; any build)
//! oxide restore-console [--tty /dev/ttyN]                                  (feature `device`)
//! ```
//! On a console the VT goes into graphics mode and keyboard and pointer are grabbed (`EVIOCGRAB`),
//! so nothing else draws or sees the keys. Esc and Ctrl+Q quit; Ctrl+C / SIGTERM from another
//! shell quit too. The console is restored on every exit path, a panic included.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use oxiterm_fb::evdev::Keymap;
use oxiterm_fb::runner::{load_pages, EventFeed, MemPresenter, Presenter, RunConfig, Runner};
use oxiterm_fb::script::ScriptFeed;

#[derive(Default)]
struct Args {
    cmd: String,
    page: Option<PathBuf>,
    scale: Option<f64>,
    keymap: Option<String>,
    script: Option<PathBuf>,
    realtime: bool,
    hold_secs: f64,
    headless: Option<(u32, u32)>,
    png: Option<PathBuf>,
    stats: bool,
    no_cursor: bool,
    max_secs: Option<f64>,
    #[allow(dead_code)]
    device: Option<String>,
    #[allow(dead_code)]
    tty: Option<String>,
    #[allow(dead_code)]
    really: bool,
    #[allow(dead_code)]
    no_vt: bool,
    #[allow(dead_code)]
    no_grab: bool,
}

/// A duration in seconds: finite and not negative (`nan` would disable the `--max-secs` deadline
/// and turn the device loop into a busy `poll(0)`).
fn secs(flag: &str, v: &str) -> Result<f64, String> {
    match v.parse::<f64>() {
        Ok(x) if x.is_finite() && x >= 0.0 => Ok(x),
        _ => Err(format!("{flag}: a non-negative number of seconds")),
    }
}

fn parse() -> Result<Args, String> {
    let mut it = std::env::args().skip(1);
    let mut a = Args { cmd: it.next().ok_or("missing command (run | restore-console)")?, ..Args::default() };
    while let Some(arg) = it.next() {
        let mut val = |n: &str| it.next().ok_or(format!("{n} needs a value"));
        match arg.as_str() {
            "--scale" => a.scale = Some(val("--scale")?.parse().map_err(|e| format!("--scale: {e}"))?),
            "--keymap" => a.keymap = Some(val("--keymap")?),
            "--script" => a.script = Some(val("--script")?.into()),
            "--realtime" => a.realtime = true,
            "--hold-secs" => a.hold_secs = secs("--hold-secs", &val("--hold-secs")?)?,
            "--max-secs" => a.max_secs = Some(secs("--max-secs", &val("--max-secs")?)?),
            "--headless" => {
                let v = val("--headless")?;
                let (w, h) = v.split_once('x').ok_or("--headless WxH")?;
                let (w, h) = (w.parse().map_err(|_| "--headless width")?, h.parse().map_err(|_| "--headless height")?);
                if !oxiterm_fb::surface::size_ok(w, h) {
                    return Err(format!("--headless {w}x{h}: empty or over the surface caps"));
                }
                a.headless = Some((w, h));
            }
            "--png" => a.png = Some(val("--png")?.into()),
            "--stats" => a.stats = true,
            "--no-cursor" => a.no_cursor = true,
            "--device" => a.device = Some(val("--device")?),
            "--tty" => a.tty = Some(val("--tty")?),
            "--really-write-device" => a.really = true,
            "--no-vt" => a.no_vt = true,
            "--no-grab" => a.no_grab = true,
            s if s.starts_with("--") => return Err(format!("unknown flag {s}")),
            _ => {
                if a.page.replace(arg.into()).is_some() {
                    return Err("only one page".into());
                }
            }
        }
    }
    Ok(a)
}

fn run_loop<P: Presenter>(a: &Args, presenter: P, feed: &mut dyn EventFeed) -> Result<Runner<P>, String> {
    let page = a.page.as_deref().ok_or("missing page path")?;
    let (pages, scripts, start) = load_pages(page)?;
    let keymap = match a.keymap.as_deref() {
        None => Keymap::Us,
        Some(k) => Keymap::parse(k).ok_or("--keymap: us or pl")?,
    };
    let cfg = RunConfig { scale: a.scale.unwrap_or(1.0), keymap, cursor: !a.no_cursor };
    let mut r = Runner::new(pages, scripts, &start, presenter, cfg)?;
    let res = r.run(feed);
    if a.stats {
        let s = &r.stats;
        eprintln!(
            "oxide: {} renders ({:.1} ms each), {} presents ({:.2} ms each, {} cursor-only), {} px presented",
            s.renders,
            s.render_ms / f64::from(s.renders.max(1)),
            s.presents,
            s.present_ms / f64::from(s.presents.max(1)),
            s.cursor_presents,
            s.pixels_presented
        );
    }
    res.map(|()| r)
}

fn script_feed(a: &Args, screen: (u32, u32)) -> Result<Option<ScriptFeed>, String> {
    let Some(p) = &a.script else { return Ok(None) };
    let mut text = std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?;
    if a.hold_secs > 0.0 {
        text.push_str(&format!("\nwait {}\n", a.hold_secs * 1000.0));
    }
    ScriptFeed::new(&text, screen, a.realtime).map(Some)
}

fn headless(a: &Args) -> Result<(), String> {
    let (w, h) = a.headless.ok_or("internal")?;
    let mut feed = script_feed(a, (w, h))?.ok_or("--headless needs --script")?;
    let r = run_loop(a, MemPresenter::new(w, h), &mut feed)?;
    if let Some(png) = &a.png {
        let mut s = oxiterm_fb::Surface::new(w, h).ok_or("size")?;
        s.rgba_mut().copy_from_slice(r.view());
        s.save_png(Path::new(png))?;
    }
    Ok(())
}

#[cfg(feature = "device")]
fn on_device(a: &Args) -> Result<(), String> {
    use oxiterm_fb::device::{self, console::ConsoleGuard, fbdev::FbPresenter, input};
    let opt_in = device::require_opt_in(a.really)?;
    let fb = a.device.as_deref().unwrap_or("/dev/fb0");
    let presenter = FbPresenter::open(Path::new(fb), &opt_in)?;
    let screen = oxiterm_fb::runner::Presenter::screen_size(&presenter);
    // Take the console first (cursor off, graphics mode), then the devices; Drop undoes both.
    let guard = ConsoleGuard::take(a.tty.as_deref(), !a.no_vt)?;
    let result = if let Some(mut feed) = script_feed(a, screen)? {
        let mut limited = Guarded { inner: &mut feed, left: a.max_secs, last: None };
        run_loop(a, presenter, &mut limited).map(|_| ())
    } else {
        let (devs, denied) = input::discover();
        for d in &devs {
            eprintln!("oxide: input {} {:?} ({})", d.path, d.kind, d.name);
        }
        if devs.is_empty() {
            let why = if denied.is_empty() { String::new() } else { format!(" ({} not accessible: {}; is the user in group `input`?)", denied.len(), denied[0]) };
            return Err(format!("no keyboard or pointer found{why}"));
        }
        let mut feed = input::DeviceFeed::new(devs, !a.no_grab)?;
        let mut limited = Guarded { inner: &mut feed, left: a.max_secs, last: None };
        run_loop(a, presenter, &mut limited).map(|_| ())
    };
    drop(guard);
    result
}

/// Wraps a feed with the safety deadline (`--max-secs`) and the signal flag, for every
/// device-mode feed (scripted ones included: an unattended run must stay stoppable).
#[cfg(feature = "device")]
struct Guarded<'a> {
    inner: &'a mut dyn EventFeed,
    left: Option<f64>,
    last: Option<f64>,
}

#[cfg(feature = "device")]
impl EventFeed for Guarded<'_> {
    fn now_ms(&mut self) -> f64 {
        self.inner.now_ms()
    }
    fn wait(&mut self, timeout_ms: Option<f64>) -> Result<Vec<oxiterm_fb::runner::FeedEvent>, String> {
        if oxiterm_fb::device::console::SIGNALLED.load(std::sync::atomic::Ordering::SeqCst) {
            return Ok(vec![oxiterm_fb::runner::FeedEvent::Quit]);
        }
        let now = self.inner.now_ms();
        let Some(limit) = self.left else { return self.inner.wait(timeout_ms) };
        let start = *self.last.get_or_insert(now);
        let remaining = limit * 1e3 - (now - start);
        if remaining <= 0.0 {
            return Ok(vec![oxiterm_fb::runner::FeedEvent::Quit]);
        }
        self.inner.wait(Some(timeout_ms.map_or(remaining, |t| t.min(remaining))))
    }
}

fn real_main() -> Result<(), String> {
    let a = parse()?;
    match a.cmd.as_str() {
        "run" if a.headless.is_some() => headless(&a),
        #[cfg(feature = "device")]
        "run" => on_device(&a),
        #[cfg(not(feature = "device"))]
        "run" => Err("this build has no device support: rebuild with `--features device`, or pass --headless WxH".into()),
        #[cfg(feature = "device")]
        "restore-console" => oxiterm_fb::device::console::restore_console(a.tty.as_deref()),
        other => Err(format!("unknown command {other:?}")),
    }
}

fn main() -> ExitCode {
    match real_main() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("oxide: {e}");
            ExitCode::FAILURE
        }
    }
}
